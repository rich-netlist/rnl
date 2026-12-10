import { readFileSync } from 'node:fs';
import { test, expect } from '../viewer.js';
import { zh, zhMenu, translated, uiLanguages, repository } from '../zh.js';

const language = (page, lang) => page.evaluate(lang => window.viewer.command(`language-${lang}`), lang);

for (const platform of ['web', 'desktop']) {
  test(`${platform}: language switches immediately, preserves the document and is remembered`, async ({page,viewer}) => {
    await viewer.open('symbol-inspector', {platform});
    const builds = await viewer.builds();
    await page.evaluate(() => { window.keptDoc=window.viewer.doc; window.keptSvg=document.querySelector('#canvas > svg'); });
    const code = await page.locator('#source .ln .code').allTextContents();
    await language(page,'zh');
    await expect(page.locator('html')).toHaveAttribute('lang','zh-CN');
    await expect(page.getByRole('tab',{name:zh('Netlist'),exact:true})).toBeVisible();
    await expect(page.locator('#tab-files')).toHaveAccessibleName(zh('Library'));
    await expect(page.locator('#tab-files .tab-key')).toHaveText('1');
    expect(await page.locator('#source .ln .code').allTextContents()).toEqual(code);
    expect(await page.evaluate(() => window.keptDoc===window.viewer.doc && window.keptSvg===document.querySelector('#canvas > svg'))).toBe(true);
    expect(await viewer.builds()).toBe(builds);
    await page.keyboard.press('1');
    await expect(page.locator('#include-file')).toHaveText(zh('Include File…'));
    await expect(page.locator('.lib-title').first()).toHaveText(zh('Files'));
    await language(page,'en');
    await expect(page.locator('.lib-title').first()).toHaveText('Files');
    await language(page,'zh');
    await viewer.open('symbol-inspector', {platform});
    await expect(page.locator('#tab-netlist')).toHaveAccessibleName(zh('Netlist'));
    await language(page,'en');
    await expect(page.locator('#tab-netlist')).toHaveAccessibleName('Netlist');
  });
}

test('the web Language submenu changes language and keeps IDs, checks and shortcuts', async ({page,viewer}) => {
  await viewer.open('04-hierarchy');
  await viewer.menuTitle('View').click();
  await page.locator('.menu-item.opens',{hasText:'Language'}).hover();
  await viewer.menuItem('language-zh').click();
  await expect(page.locator('html')).toHaveAttribute('lang','zh-CN');
  await viewer.menuTitle(zhMenu('&View')).click();
  await page.locator('.menu-item.opens',{hasText:zh('Language')}).hover();
  await expect(viewer.menuItem('language-zh')).toHaveAttribute('aria-checked','true');
  await expect(viewer.menuItem('language-en')).toHaveAttribute('aria-checked','false');
  await viewer.menuItem('language-en').click();
  await page.keyboard.press('Control+b');
  await page.keyboard.press('3');
  await expect(page.locator('#pane-hierarchy')).toBeVisible();
});

test('language changes keep unsaved editor content, selection and the translated dialog actions', async ({page,viewer}) => {
  await viewer.open('04-hierarchy', {platform:'desktop'});
  await page.keyboard.press('Control+q');
  const area=page.locator('#source textarea:visible');
  await area.fill('* Library Save Cancel <b>plain text</b>\n.end');
  await area.evaluate(el=>el.setSelectionRange(3,10));
  await language(page,'zh');
  await expect(area).toHaveValue('* Library Save Cancel <b>plain text</b>\n.end');
  expect(await area.evaluate(el=>[el.selectionStart,el.selectionEnd])).toEqual([3,10]);
  await expect(page.locator('#edit-state')).toHaveText(zh('Changes not applied yet'));
  await page.evaluate(()=>window.viewer.command('discard-edits'));
  const dialog=page.locator('dialog.dialog');
  await expect(dialog).toContainText(zh('Discard the changes that have not been applied and exit editing?'));
  await dialog.getByRole('button',{name:zh('Cancel'),exact:true}).click();
  await expect(area).toBeVisible();
  await page.evaluate(()=>window.viewer.command('discard-edits'));
  await dialog.getByRole('button',{name:zh('Discard Changes'),exact:true}).click();
  await expect(area).toHaveCount(0);
  expect(await viewer.calls('save')).toEqual([]);
});

test('parser and solver messages stay verbatim while UI headings and counters change', async ({page,viewer}) => {
  await viewer.open('12-diagnostics', {platform:'desktop'});
  const messages = await page.locator('#diags .diag:not(.package-hint) .msg').allTextContents();
  expect(messages.length).toBeGreaterThan(0);
  await language(page,'zh');
  expect(await page.locator('#diags .diag:not(.package-hint) .msg').allTextContents()).toEqual(messages);
  await expect(page.locator('#counts')).not.toContainText('error');
  await viewer.open('T4-miller-conflicts',{platform:'desktop'});
  await page.keyboard.press('F9');
  await page.waitForFunction(()=>document.body.classList.contains('preview')&&!document.body.classList.contains('solving'));
  const report = await page.locator('.solve-line .msg, .solve-line .more, .solve-summary').allTextContents();
  const heading=page.locator('.solve-group summary').first(); // (the first group of the report: the facts discarded)
  await expect(heading).toContainText(zh('Discarded in the order of 8.5'));
  await language(page,'en');
  await expect(heading).toContainText('Discarded in the order of 8.5');
  expect(await page.locator('.solve-line .msg, .solve-line .more, .solve-summary').allTextContents()).toEqual(report);
});

test('translated dialogs preserve child controls and validation; filenames are never translated', async ({page,viewer}) => {
  await viewer.open('04-hierarchy',{platform:'desktop'});
  await language(page,'zh');
  await page.evaluate(()=>window.viewer.command('grid-settings'));
  const dialog=page.locator('dialog.dialog');
  await expect(dialog).toContainText(zh('Grid Settings'));
  const inputs=await dialog.locator('input').count();
  await page.evaluate(async()=>{ const {setLanguage}=await import('./i18n.js'); await setLanguage('en'); });
  await expect(dialog).toContainText('Grid Settings');
  expect(await dialog.locator('input').count()).toBe(inputs);
  await dialog.getByRole('button',{name:'Cancel',exact:true}).click();
  const result=await page.evaluate(async()=>{
    const {m,setText,append,setLanguage}=await import('./i18n.js');
    const container=document.createElement('div');
    document.body.append(container);
    setText(container,m('Save'));
    const raw=document.createElement('span'); setText(raw,'Save'); append(container,raw,m`Open ${'<b>Library</b>'}`);
    await setLanguage('zh-CN');
    const value={text:container.textContent,html:container.querySelector('b'),raw:raw.textContent};
    container.remove();return value;
  });
  expect(result).toEqual({text:`${zh('Save')}Save${zh('Open {0}','<b>Library</b>')}`,html:null,raw:'Save'});
});

test('Chinese system language is the initial default, explicit English wins on restart', async ({page,viewer}) => {
  await page.addInitScript(()=>Object.defineProperty(navigator,'languages',{get:()=>['zh-CN','en-US']}));
  await viewer.open(null);
  await expect(page.locator('#tab-files')).toHaveAccessibleName(zh('Library'));
  await language(page,'en');
  await viewer.open(null);
  await expect(page.locator('#tab-files')).toHaveAccessibleName('Library');
});

test('an open clipboard dialog updates its labels without changing text or selected format', async ({page,viewer}) => {
  await viewer.open('04-hierarchy');
  await page.evaluate(() => { navigator.clipboard.readText = async () => '* Save Library\nR1 p n 1k'; });
  await page.evaluate(() => window.viewer.command('load-clipboard'));
  const dialog = page.locator('dialog.dialog');
  await dialog.locator('input[value="scs"]').check();
  const code = await dialog.locator('.clip-preview').textContent();
  await page.evaluate(async () => (await import('./i18n.js')).setLanguage('zh-CN'));
  await expect(dialog.locator('.dialog-note').first()).toContainText(zh('{0} lines',2));
  await expect(dialog.getByRole('radio', {name:`${zh('Spectre netlist')} (.scs)`})).toBeChecked();
  await expect(dialog.locator('.clip-preview')).toHaveText(code);
  await dialog.getByRole('button',{name:zh('Cancel'),exact:true}).click();
});

test('symbol labels switch live and obsolete source tooltips stay removed after changing level', async ({page,viewer}) => {
  await viewer.open('symbol-inspector');
  await page.locator('#show-failed').check();
  const line=viewer.line(21);
  await expect(line).toHaveAttribute('title', /Not drawn/);
  await page.evaluate(async () => {
    const doc=window.viewer.doc;
    const level=doc.levels.findIndex(l=>l.title==='leaf');
    // Exercise a label whose automatic position is optional in the document protocol.
    for (const s of Object.values(doc.symbols)) for(const l of s.labels) l.at=null;
    (await import('./subcircuits.js')).enterRoot(level);
  });
  await expect(line).not.toHaveAttribute('title');
  await page.keyboard.press('4');
  await expect(page.locator('.symbol-label-list')).toContainText('automatic position');
  await viewer.symbolFitted();
  const svg=await page.locator('.symbol-preview > svg').getAttribute('viewBox');
  await language(page,'zh');
  await expect(page.locator('.symbol-label-list')).toContainText(zh(' · automatic position').replace(/^ · /,''));
  await expect(page.locator('.symbol-origin-info')).toHaveText(zh('Defined in {0}','leaf'));
  await expect(line).not.toHaveAttribute('title');
  await expect(page.locator('.symbol-preview > svg')).toHaveAttribute('viewBox',svg);
});

test('a pseudo language shows every text of the menu bar and the panel tabs translated (decision 0015)', async ({page,viewer}) => {
  // only the fake shell offers it, with ?pseudo: every text of the catalogs, its letters accented, in ［…］
  await viewer.open('04-hierarchy', {pseudo: '1'});
  await language(page,'qps');
  await expect(page.locator('html')).toHaveAttribute('lang','qps-ploc');
  await expect(page.locator('#tab-files')).toHaveAccessibleName(/^［/);
  // every title and entry of the web's menu bar but the names of the languages, which are their own
  const plain = await page.evaluate(() => [...document.querySelectorAll('.menu-title, .menu-item')]
    .filter((el) => !el.dataset.id?.startsWith('language-'))
    .map((el) => (el.querySelector('.label') ?? el).textContent.trim())
    .filter((text) => /[A-Za-z]/.test(text) && !text.startsWith('［')));
  expect(plain).toEqual([]);
  for (const tab of ['files','netlist','hierarchy','symbol']) await expect(page.locator(`#tab-${tab}`)).toHaveAccessibleName(/^［/);
  await language(page,'en');
  await expect(page.locator('html')).toHaveAttribute('lang','en');
  await expect(page.locator('#tab-files')).toHaveAccessibleName('Library');
});

test('a language whose catalog cannot be read is left out, and the page starts without it (decision 0015)', async ({page,viewer}) => {
  await page.addInitScript(() => Object.defineProperty(Navigator.prototype, 'languages', { get: () => ['zh-CN','en-US'], configurable: true }));
  await page.route('**/locales/zh-CN.json', (route) => route.fulfill({ status: 500, body: 'unavailable' }));
  await viewer.open('04-hierarchy');
  await expect(page.locator('html')).toHaveAttribute('lang','en');
  // in English, naming the language in English, whatever the interface's language (decision 0015)
  const chinese = uiLanguages(repository).find((l) => l.code === 'zh-CN').english;
  await expect(page.locator('#note')).toHaveText(`The interface could not load ${chinese}; it is offered in the other languages.`);
  // English and every other language but the one that failed
  await expect(page.locator('.menu-item[data-id^="language-"]')).toHaveCount(uiLanguages(repository).length - 1);
  await expect(page.locator('#tab-files')).toHaveAccessibleName('Library');
});

test('a system language takes the language that fits it longest, whatever the order of the list', async ({page,viewer}) => {
  // Traditional Chinese after Simplified Chinese, as the registry lists them: zh-TW is not Simplified's zh
  await page.addInitScript(() => Object.defineProperty(Navigator.prototype, 'languages', { get: () => ['zh-TW','en-US'], configurable: true }));
  await viewer.open('04-hierarchy');
  await expect(page.locator('html')).toHaveAttribute('lang','zh-Hant');
  await expect(page.locator('#tab-files')).toHaveAccessibleName(translated('zh-hant', 'Library'));
});

test('without the list of languages the page starts in English alone (decision 0015)', async ({page,viewer}) => {
  await page.route('**/locales/languages.json', (route) => route.fulfill({ status: 500, body: 'unavailable' }));
  await viewer.open('04-hierarchy');
  await expect(page.locator('html')).toHaveAttribute('lang','en');
  await expect(page.locator('#note')).toContainText("The interface's languages could not be loaded");
  await expect(page.locator('.menu-item[data-id^="language-"]')).toHaveCount(1);
});

// a catalog's text of an English one, as the page shows it: English when the catalog has none
const own = (lang, english) => {
  const catalog = JSON.parse(readFileSync(new URL(`../../../i18n/${lang}/viewer.json`, import.meta.url), 'utf8'));
  return typeof catalog[english] === 'string' ? catalog[english] : english;
};
const plain = (text) => text.split('\t')[0].replace('&', '');

test('the Language submenu has a globe, and it and the View menu keep an English word in every other language (decision 0015)', async ({page,viewer}) => {
  await viewer.open('04-hierarchy');
  // the menu that holds the globe: the View menu, whatever its language
  const view = page.locator('#menubar .menu').filter({ has: page.locator('.menu-icon') }).locator('.menu-title');
  const sub = page.locator('.menu-item.opens').filter({ has: page.locator('.menu-icon') });
  const check = async (viewText, languageText, lang) => {
    await expect(view.locator('.label'), lang).toHaveText(viewText);
    await view.click();
    await expect(sub.locator('.label'), lang).toHaveText(languageText);
    await expect(sub.locator('.menu-icon'), lang).toHaveCount(1);
    // the names of the languages are as they were: each in its own writing, with no English added
    await sub.hover();
    for (const l of uiLanguages(repository)) await expect(viewer.menuItem(`language-${l.lang}`).locator('.label'), `${lang}: ${l.lang}`).toHaveText(l.name);
    await page.keyboard.press('Escape');
  };
  // English: the labels as they were, and the globe
  await check('View', 'Language', 'en');
  for (const l of uiLanguages(repository).slice(1)) {
    await language(page, l.lang);
    await expect(page.locator('html')).toHaveAttribute('lang', l.code);
    // the English words come from the table, not from the catalog: the catalog's own words are what is before them
    await check(`${plain(own(l.lang, '&View'))} (View)`, `${plain(own(l.lang, '&Language'))} (Language)`, l.lang);
  }
  await language(page, 'en');
  await check('View', 'Language', 'en again');
});

// the first start walks the browser's list of languages in its order and takes the first that is offered, as
// the site's root does; a saved choice comes first; the language is the registry's first published one
const other = uiLanguages(repository)[1];
const tag = other.matches[0];
for (const { name, list, saved, system, expected } of [
  { name: `[it-IT, ${tag}] takes ${other.lang}, the first of the list that is offered`, list: ['it-IT', tag], expected: other.code },
  { name: `[it-IT, ${tag}-XX] takes ${other.lang}: a region is the language's`, list: ['it-IT', `${tag}-XX`], expected: other.code },
  { name: '[it-IT] is English: nothing in the list is offered', list: ['it-IT'], expected: 'en' },
  { name: `[it-IT, en-US, ${tag}] is English, the first of the list that is offered`, list: ['it-IT', 'en-US', tag], expected: 'en' },
  { name: `[${tag}] with English saved is English: the saved choice comes first`, list: [tag], saved: 'en', expected: 'en' },
  { name: `the shell's ${tag} takes precedence over the browser's English`, list: ['en-US'], system: [tag], expected: other.code },
  { name: `with an empty shell list, the browser's ${tag} is used`, list: [tag], system: [], expected: other.code },
]) {
  test(`the language of the first start: ${name}`, async ({page,viewer}) => {
    await page.addInitScript(({ languages, saved, system }) => {
      Object.defineProperty(Navigator.prototype, 'languages', { get: () => languages, configurable: true });
      if (saved) localStorage.setItem('language', JSON.stringify(saved));
      window.fakeSystemLanguages = system;
    }, { languages: list, saved, system });
    await viewer.open('04-hierarchy');
    await expect(page.locator('html')).toHaveAttribute('lang', expected);
  });
}

// The page reads the catalog of the language it starts in and no other, and one more when a language is chosen: the
// requests for locales/ are what is checked, on the fake shell (which reads them as the web shell does).
const localeRequests = (page) => {
  const names = [];
  page.on('request', (request) => { const m = /\/locales\/([^/?]+)\.json/.exec(request.url()); if (m) names.push(m[1]); });
  return names;
};

test('a start in English reads no catalog, only the languages and the list of the texts they translate', async ({page,viewer}) => {
  const names = localeRequests(page);
  await viewer.open('04-hierarchy');
  await expect(page.locator('html')).toHaveAttribute('lang','en');
  expect([...names].sort()).toEqual(['keys', 'languages']);
});

test('a start in Chinese reads its catalog and no other', async ({page,viewer}) => {
  await page.addInitScript(() => Object.defineProperty(Navigator.prototype, 'languages', { get: () => ['zh-CN','en-US'], configurable: true }));
  const names = localeRequests(page);
  await viewer.open('04-hierarchy');
  await expect(page.locator('html')).toHaveAttribute('lang','zh-CN');
  await expect(page.locator('#tab-files')).toHaveAccessibleName(zh('Library'));
  expect([...names].sort()).toEqual(['keys', 'languages', 'zh-CN']);
});

test('a catalog is read when its language is first chosen, once, and the static texts are translated by it', async ({page,viewer}) => {
  const names = localeRequests(page);
  await viewer.open('04-hierarchy');
  await expect(page.locator('#tab-files')).toHaveAccessibleName('Library');
  await language(page,'de');
  await expect(page.locator('html')).toHaveAttribute('lang','de');
  await expect(page.locator('#tab-files')).toHaveAccessibleName(translated('de', 'Library'));
  await language(page,'en');
  await language(page,'de');
  await language(page,'zh');
  await expect(page.locator('#tab-files')).toHaveAccessibleName(zh('Library'));
  await language(page,'de');
  await expect(page.locator('#tab-files')).toHaveAccessibleName(translated('de', 'Library'));
  expect(names.filter((n) => n === 'de')).toHaveLength(1);
  expect(names.filter((n) => n === 'zh-CN')).toHaveLength(1);
  expect(names.filter((n) => n === 'ja')).toHaveLength(0);
});

test('a language whose catalog cannot be read when it is chosen is told of, and the language stays', async ({page,viewer}) => {
  await viewer.open('04-hierarchy');
  await page.route('**/locales/de.json', (route) => route.fulfill({ status: 500, body: 'unavailable' }));
  // (the command waits for the dialog to be closed, so it is not awaited)
  await page.evaluate(() => { void window.viewer.command('language-de'); });
  const dialog = page.locator('dialog.dialog');
  await expect(dialog).toContainText('Could not change language');
  await expect(page.locator('html')).toHaveAttribute('lang','en');
  await expect(page.locator('#tab-files')).toHaveAccessibleName('Library');
  // and it can be chosen again, once the catalog is there
  await dialog.getByRole('button').first().click();
  await page.unroute('**/locales/de.json');
  await language(page,'de');
  await expect(page.locator('html')).toHaveAttribute('lang','de');
});
