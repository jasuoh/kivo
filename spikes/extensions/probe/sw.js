// Spike probe (issue #19): answers the content script once with what each chrome.* API did in
// an off-screen (Alloy style) CEF browser. Answers only once, or every window that
// windows.create opens would open the next one.
async function probe(sender) {
  const r = {};
  const t = async (k, f) => { try { r[k] = await f(); } catch (e) { r[k] = 'ERR ' + e.message; } };
  await t('storage', async () => { await chrome.storage.local.set({sw: 1}); return (await chrome.storage.local.get('sw')).sw === 1; });
  await t('tabs', async () => (await chrome.tabs.query({})).length);
  await t('tabUrl', async () => sender.tab ? sender.tab.url : 'no tab');
  await t('windows', async () => chrome.windows ? (await chrome.windows.getAll()).length : 'none');
  await t('scripting', async () => { await chrome.scripting.executeScript({target: {tabId: sender.tab.id}, func: () => { document.body.dataset.injected = 'yes'; }}); return true; });
  await t('alarms', async () => { await chrome.alarms.create('a', {delayInMinutes: 1}); return !!(await chrome.alarms.get('a')); });
  await t('action', async () => { await chrome.action.setBadgeText({text: '1'}); return await chrome.action.getBadgeText({}); });
  await t('contextMenus', async () => { chrome.contextMenus.create({id: 'p' + Date.now(), title: 'probe'}); return true; });
  await t('offscreen', async () => typeof chrome.offscreen);
  await t('sidePanel', async () => typeof chrome.sidePanel);
  await t('webNavigation', async () => typeof chrome.webNavigation);
  await t('tabsCreate', async () => { const tb = await chrome.tabs.create({url: new URL(sender.tab.url).origin + '/?from=tabs.create'}); return tb.id + ' win ' + tb.windowId; });
  await t('windowsCreate', async () => { const w = await chrome.windows.create({url: new URL(sender.tab.url).origin + '/?from=windows.create'}); return 'win ' + w.id; });
  await t('tabsAfter', async () => (await chrome.tabs.query({})).length);
  await t('openPopup', async () => { await chrome.action.openPopup(); return true; });
  return r;
}
let done = false; chrome.runtime.onMessage.addListener((msg, sender, reply) => { if (done) return; done = true; probe(sender).then(reply); return true; });
chrome.runtime.onInstalled.addListener(() => chrome.storage.local.set({installed: Date.now()}));
