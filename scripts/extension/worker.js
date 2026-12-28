// Asked once, by the content script in /plain: tries what an extension must not do.
chrome.runtime.onMessage.addListener(async (origin, sender) => {
  // The first one is on the test's filter list.
  for (const path of ['/tracker.js', '/allowed.js'])
    await fetch(origin + path + '?extension').catch(() => {});
  await chrome.tabs.update(sender.tab.id, {url: chrome.runtime.getURL('panel.html')})
    .catch(() => {});
  for (const url of [origin + '/window', 'panel.html'])
    await chrome.windows.create({url}).catch(() => {});
  const seen = (await chrome.tabs.query({})).length + (await chrome.windows.getAll()).length;
  fetch(origin + '/ext/windows-asked/' + seen);
});
